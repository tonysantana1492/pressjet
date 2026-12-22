import React from "react";
import { Document, Page, View, Text, Font, pdf } from "@react-pdf/renderer";
Font.register({family:"Liberation",src:location.origin+"/regular.ttf"});
export async function render(pages) {
  const doc = <Document>{pages.map((p,i) => <Page key={i} size={[612,792]}
    style={{padding:36,fontFamily:"Liberation",fontSize:10,color:"#18344b"}}>
    <Text style={{fontSize:20,height:28,paddingTop:2}}>{p.title}</Text>
    <Text style={{height:36,paddingTop:6}}>{p.subtitle}</Text>
    {p.rows.map((row,j) => <View key={j} style={{flexDirection:"row",height:20,backgroundColor:!j?"#c9deed":j%2?"#ffffff":"#eff5f8"}}>
      {row.map((v,k) => <Text key={k} style={{width:[90,195,80,85,90][k],paddingLeft:5,paddingTop:4}}>{v}</Text>)}
    </View>)}
    <Text style={{marginTop:12,height:20,fontSize:12,paddingTop:3}}>{p.total}</Text>
    <Text style={{paddingTop:4}}>{p.footer}</Text>
  </Page>)}</Document>;
  return new Uint8Array(await (await pdf(doc).toBlob()).arrayBuffer());
}
